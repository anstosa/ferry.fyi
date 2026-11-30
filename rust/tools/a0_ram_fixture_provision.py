"""One temporary, non-executing integrity fixture; no retained source bodies."""

from __future__ import annotations

import ctypes
import hashlib
import json
import mmap
import os
import resource
import secrets
import stat
import time
from collections.abc import Callable
from contextlib import ExitStack
from dataclasses import dataclass
from pathlib import PurePosixPath

from a0_clean_fixture_expat_revision import load_receipts, revision
from a0_clean_fixture_source_check import (
    MANIFEST,
    MANIFEST_SHA256,
    identity,
    open_parent,
)

CANDIDATE_SHA256 = "dff6028d0e05dcc24425a6ee8329bc95e9765e1da5a61b8f26826ac859c6de64"
RECEIPT_SHA256 = "cb530c35ba486f8af16e8987bc2bc9f7a0c733f798ac0354c89bf93bb1c823d8"
PEAK_LIMIT = 425_624_522
BUFFER_BYTES = 262_144
OVERHEAD = 64 * 1024**2
TMPFS_MAGIC = 0x01021994
DIR_FLAGS = os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC
LIBC = ctypes.CDLL(None, use_errno=True)
LIBC.mlock.argtypes = [ctypes.c_void_p, ctypes.c_size_t]
LIBC.mlock.restype = ctypes.c_int
LIBC.fstatfs.argtypes = [ctypes.c_int, ctypes.c_void_p]
LIBC.fstatfs.restype = ctypes.c_int
LIBC.prctl.argtypes = [
    ctypes.c_int,
    ctypes.c_ulong,
    ctypes.c_ulong,
    ctypes.c_ulong,
    ctypes.c_ulong,
]
LIBC.prctl.restype = ctypes.c_int


# compute the page-rounded allocation without wrapping or accepting zero lengths
def round_pages(size: int, page: int) -> int:
    # require exact positive numeric inputs
    if type(size) is not int or type(page) is not int or size <= 0 or page <= 0:
        raise ValueError("invalid mapping size")
    return ((size + page - 1) // page) * page


# account for every independent destination and the reusable locked buffer
def required_lock_bytes(rows: list[dict], sizes: dict[str, int], page: int) -> int:
    return sum(
        round_pages(sizes[row["source_candidate"]], page) for row in rows
    ) + round_pages(BUFFER_BYTES, page)


# map writable non-executable memory and lock it before any source body enters
def locked_mapping(fd: int | None, size: int) -> mmap.mmap:
    # reject impossible lengths before asking the kernel
    if not 0 < size <= PEAK_LIMIT:
        raise ValueError("mapping exceeds fixture envelope")
    memory = mmap.mmap(
        -1 if fd is None else fd,
        size,
        flags=mmap.MAP_PRIVATE | mmap.MAP_ANONYMOUS if fd is None else mmap.MAP_SHARED,
        prot=mmap.PROT_READ | mmap.PROT_WRITE,
    )
    try:
        # keep the owned mapping out of ordinary process core dumps
        memory.madvise(mmap.MADV_DONTDUMP)
        address = ctypes.addressof(ctypes.c_char.from_buffer(memory))
        # fail closed before any copying if a page cannot be locked
        if LIBC.mlock(address, size) != 0:
            error = ctypes.get_errno()
            raise OSError(error, "mlock failed")
        return memory
    except BaseException:
        memory.close()
        raise


# transfer through the locked read buffer and kernel writes into prelocked file pages
def copy_to_held(
    source_fd: int, size: int, destinations: list[Destination], buffer: mmap.mmap
) -> None:
    # require every independently owned destination to be mapped and prelocked
    if not destinations or any(
        dst.memory is None or len(dst.memory) != size for dst in destinations
    ):
        raise ValueError("destination size differs")
    offset = 0
    with memoryview(buffer) as view:
        # read directly into locked pages; never create a raw Python bytes body
        while offset < size:
            with view[: min(len(view), size - offset)] as region:
                count = os.readv(source_fd, [region])
                # reject early EOF instead of accepting partially staged content
                if count <= 0:
                    raise ValueError("source ended early")
                with region[:count] as body:
                    # write exactly to each already locked destination's backing inode
                    for destination in destinations:
                        written = 0
                        # handle a partial kernel write without retaining a body copy
                        while written < count:
                            amount = os.pwritev(
                                destination.fd, [body[written:]], offset + written
                            )
                            # reject stalled writes rather than retrying indefinitely
                            if amount <= 0:
                                raise ValueError("destination write stalled")
                            written += amount
            offset += count
        # verify exact EOF with the same locked scratch page
        if os.readv(source_fd, [view[:1]]):
            raise ValueError("source has trailing content")


# verify a temporary destination is actually on tmpfs by its held descriptor
def require_tmpfs(fd: int) -> None:
    # use the native x86_64 statfs layout with ample aligned result storage
    if ctypes.sizeof(ctypes.c_long) != 8:
        raise ValueError("unsupported statfs ABI")
    result = (ctypes.c_long * 32)()
    # do not rely on a pathname or a label for filesystem identity
    if LIBC.fstatfs(fd, ctypes.byref(result)) != 0 or result[0] != TMPFS_MAGIC:
        raise ValueError("fixture backing is not tmpfs")


# parse a normalized fixture-only path without resolving anything on the host
def relative_parts(path: str) -> tuple[str, ...]:
    parsed = PurePosixPath(path)
    # require the exact reviewed lexical form
    if (
        parsed.anchor != "/"
        or str(parsed) != path
        or ".." in parsed.parts
        or path == "/"
    ):
        raise ValueError("invalid fixture path")
    return parsed.parts[1:]


# open only an owned fixture directory by relative no-follow traversal
def fixture_directory(root_fd: int, parts: tuple[str, ...]) -> int:
    current = os.dup(root_fd)
    try:
        # walk known directory components only
        for part in parts:
            child = os.open(part, DIR_FLAGS, dir_fd=current)
            os.close(current)
            current = child
        return current
    except BaseException:
        os.close(current)
        raise


# verify the exact physical fixture graph and derive absence from its full listing
def verify_shape(
    rows: list[dict], dirs: list[str], absent: list[str], root_fd: int
) -> None:
    expected_files = {row["path"] for row in rows}
    expected_dirs = set(dirs)
    # reject duplicate entries and any excluded selector
    if (
        len(expected_files) != len(rows)
        or len(expected_dirs) != len(dirs)
        or expected_files & expected_dirs
        or (expected_files | expected_dirs) & set(absent)
    ):
        raise ValueError("fixture inventory conflicts")
    all_paths = expected_files | expected_dirs
    seen = set()
    device = os.fstat(root_fd).st_dev
    # check every directory's exact immediate entries
    for directory in ["/", *sorted(expected_dirs)]:
        fd = fixture_directory(
            root_fd, () if directory == "/" else relative_parts(directory)
        )
        try:
            meta = os.fstat(fd)
            # require a private, same-device directory
            if (
                meta.st_dev != device
                or meta.st_uid != os.getuid()
                or stat.S_IMODE(meta.st_mode) != 0o700
            ):
                raise ValueError("fixture directory identity differs")
            expected = {
                PurePosixPath(path).name
                for path in all_paths
                if str(PurePosixPath(path).parent) == directory
            }
            # reject any extra or missing physical entry
            if set(os.listdir(fd)) != expected:
                raise ValueError("fixture directory inventory differs")
            # validate each listed child without following a link
            for name in expected:
                path = f"{directory.rstrip('/')}/{name}"
                info = os.stat(name, dir_fd=fd, follow_symlinks=False)
                # reject unexpected ownership or a different backing mount
                if info.st_dev != device or info.st_uid != os.getuid():
                    raise ValueError("fixture child identity differs")
                # prove regular-file copies are distinct and non-executable
                if path in expected_files:
                    inode = (info.st_dev, info.st_ino)
                    # reject hardlinks, special files and any executable permissions
                    if (
                        not stat.S_ISREG(info.st_mode)
                        or info.st_nlink != 1
                        or stat.S_IMODE(info.st_mode) != 0o600
                        or inode in seen
                    ):
                        raise ValueError("fixture file identity differs")
                    seen.add(inode)
                elif not stat.S_ISDIR(info.st_mode):
                    raise ValueError("fixture directory is not regular")
        finally:
            os.close(fd)
    # guarantee every declared file was reached by its listed parent
    if len(seen) != len(expected_files):
        raise ValueError("fixture graph is incomplete")


@dataclass
class Source:
    path: str
    parent: int
    name: str
    fd: int
    before: os.stat_result
    digest: str


@dataclass
class Destination:
    parent: int
    name: str
    fd: int
    inode: tuple[int, int]
    source: str
    memory: mmap.mmap | None = None


# load only the two exact nonauthorizing evidence inputs and their predecessors
def load_candidate() -> tuple[dict, dict[str, int]]:
    raw = (MANIFEST.parent / "a0-clean-fixture-proposal-v2-held.json").read_bytes()
    receipt = (
        MANIFEST.parent / "a0-clean-fixture-revised-joint-source-check-v1.json"
    ).read_bytes()
    # reject any drift before reading canonical sources
    if (
        hashlib.sha256(raw).hexdigest() != CANDIDATE_SHA256
        or hashlib.sha256(receipt).hexdigest() != RECEIPT_SHA256
    ):
        raise ValueError("fixture evidence differs")
    candidate = json.loads(raw)
    observed = json.loads(receipt)
    # require exact reviewed candidate and original custody
    if (
        candidate != revision(load_receipts())
        or hashlib.sha256(MANIFEST.read_bytes()).hexdigest() != MANIFEST_SHA256
    ):
        raise ValueError("candidate derivation differs")
    pins = {
        row["path"]: row["expected_sha256"]
        for row in candidate["historical_source_candidates"]
    }
    # require the entire single approved integrity pass and unchanged bounds
    if (
        len(pins) != 55
        or len(observed["verified"]) != 55
        or {row["path"]: row["sha256"] for row in observed["verified"]} != pins
        or observed["failure"] is not None
        or candidate["bytes"]["proposed_peak"] != PEAK_LIMIT
        or candidate["bytes"]["whole_host_docker_containerd_cap"] != 640 * 1024**3
    ):
        raise ValueError("candidate extent differs")
    return candidate, {row["path"]: row["bytes"] for row in observed["verified"]}


# open one canonical source without following aliases or reading its body yet
def hold_source(root: int, row: dict, size: int) -> Source:
    parent, name = open_parent(root, row["path"])
    try:
        before = os.stat(name, dir_fd=parent, follow_symlinks=False)
        # require exact original source metadata and the freshly pinned length
        if (
            not stat.S_ISREG(before.st_mode)
            or before.st_uid != 0
            or before.st_mode & 0o022
            or before.st_size != size
            or not 0 < size <= row["max_bytes"]
            or (row["exact_bytes"] is not None and size != row["exact_bytes"])
        ):
            raise ValueError("source metadata differs")
        fd = os.open(
            name,
            os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
            dir_fd=parent,
        )
        try:
            # prove the actual held descriptor matches the observed leaf
            if identity(os.fstat(fd)) != identity(before):
                raise ValueError("source changed before hold")
            return Source(row["path"], parent, name, fd, before, row["expected_sha256"])
        except BaseException:
            os.close(fd)
            raise
    except BaseException:
        os.close(parent)
        raise


# verify the original canonical source bookend while its descriptor is still held
def source_bookend(root: int, source: Source) -> None:
    closing, name = open_parent(root, source.path)
    try:
        # require both descriptor and path identity to remain unchanged
        if (
            identity(os.fstat(source.fd)) != identity(source.before)
            or identity(os.fstat(closing)) != identity(os.fstat(source.parent))
            or identity(os.stat(name, dir_fd=closing, follow_symlinks=False))
            != identity(source.before)
        ):
            raise ValueError("source changed during fixture custody")
    finally:
        os.close(closing)


# record interruption without tearing an object-creation/ownership registration
interruption_requested = False


# defer ordinary interruption until the next safe operation boundary
def interrupted(_signum: int, _frame: object) -> None:
    global interruption_requested
    interruption_requested = True


# enforce a bounded work window without killing a process that owns locked files
def check_window(start: float) -> None:
    # stop before the next operation on signal or wall-clock exhaustion
    if interruption_requested or time.monotonic() - start > 20:
        raise InterruptedError("fixture window interrupted")


# remove only an exact owned empty directory
def retire_directory(parent: int, name: str, fd: int) -> None:
    try:
        info = os.stat(name, dir_fd=parent, follow_symlinks=False)
        held = os.fstat(fd)
        # do not remove a replacement directory or unknown contents
        if (info.st_dev, info.st_ino) != (held.st_dev, held.st_ino):
            raise ValueError("fixture cleanup directory differs")
        os.rmdir(name, dir_fd=parent)
    finally:
        os.close(fd)


# create a private directory and register exact cleanup before adding contents
def create_directory(owner: ExitStack, parent: int, name: str) -> int:
    os.mkdir(name, 0o700, dir_fd=parent)
    try:
        fd = os.open(name, DIR_FLAGS, dir_fd=parent)
    except BaseException:
        # this exclusive empty entry has not acquired any body bytes
        os.rmdir(name, dir_fd=parent)
        raise
    owner.callback(retire_directory, parent, name, fd)
    return fd


# remove a known regular-file entry before releasing its locked mapping
def retire_destination(destination: Destination) -> None:
    try:
        info = os.stat(
            destination.name, dir_fd=destination.parent, follow_symlinks=False
        )
        # never delete a different object to make cleanup appear clean
        if (info.st_dev, info.st_ino) != destination.inode:
            raise ValueError("fixture cleanup identity differs")
        os.unlink(destination.name, dir_fd=destination.parent)
        # reject any unexpected remaining link to the body
        if os.fstat(destination.fd).st_nlink != 0:
            raise ValueError("fixture body still linked")
    finally:
        try:
            # unmap after the exact unlink attempt and still retire the FD
            if destination.memory is not None:
                destination.memory.close()
        finally:
            os.close(destination.fd)


# check fresh available guest memory without relying on free swap
def require_available_memory() -> None:
    with open("/proc/meminfo", "rb") as stream:
        lines = stream.read(65537)
    # abort on an unexpected procfs input shape
    if len(lines) > 65536:
        raise ValueError("memory observation exceeds ceiling")
    rows = [
        line.split() for line in lines.splitlines() if line.startswith(b"MemAvailable:")
    ]
    # require one exact kernel kB field and full conservative headroom
    if (
        len(rows) != 1
        or len(rows[0]) != 3
        or rows[0][2] != b"kB"
        or int(rows[0][1]) * 1024 < PEAK_LIMIT
    ):
        raise ValueError("insufficient available guest memory")


# stage already held sources; never resolve an installed path in the fixture owner
def stage_owned(
    candidate: dict,
    sizes: dict[str, int],
    shm: int,
    sources: list[Source],
    verify_hashes: Callable[[list[tuple[int, int, str]]], int],
) -> dict:
    page = os.sysconf("SC_PAGE_SIZE")
    rows = candidate["parent_layout"] + candidate["target_layout"]
    locked_bytes = required_lock_bytes(rows, sizes, page)
    limit, _ = resource.getrlimit(resource.RLIMIT_MEMLOCK)
    # never raise resource limits or allocate beyond the approved envelope
    if locked_bytes + OVERHEAD > PEAK_LIMIT or (
        limit != resource.RLIM_INFINITY and locked_bytes > limit
    ):
        raise ValueError("locked memory envelope unavailable")
    destinations: list[Destination] = []
    start = time.monotonic()
    # the caller owns the backing and source descriptors
    with ExitStack() as owner:
        require_tmpfs(shm)
        space = os.fstatvfs(shm)
        # require the full rounded mappings plus bounded overhead, and actual free RAM
        if space.f_bavail * space.f_frsize < locked_bytes + OVERHEAD:
            raise ValueError("insufficient tmpfs space")
        require_available_memory()
        # allocate the locked reusable buffer before source bodies enter
        buffer = locked_mapping(None, BUFFER_BYTES)
        owner.callback(buffer.close)
        fixture_fd = create_directory(
            owner, shm, "ferry-a0-inert-" + secrets.token_hex(16)
        )
        require_tmpfs(fixture_fd)
        fixture_device = os.fstat(fixture_fd).st_dev
        roots = {}
        # create independent directory trees and lock every file before reading any body
        for label in ("parent", "target"):
            check_window(start)
            root_fd = create_directory(owner, fixture_fd, label)
            roots[label] = root_fd
            nodes = {"/": root_fd}
            # create the exact declared directories under the owned root
            for path in candidate[f"{label}_directories"]:
                parts = relative_parts(path)
                parent_fd = nodes[str(PurePosixPath(path).parent)]
                nodes[path] = create_directory(owner, parent_fd, parts[-1])
            # create regular no-execute files and pre-lock their pages
            for row in candidate[f"{label}_layout"]:
                check_window(start)
                path = PurePosixPath(row["path"])
                parent_fd = nodes[str(path.parent)]
                fd = os.open(
                    path.name,
                    os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_RDWR | os.O_CLOEXEC,
                    0o600,
                    dir_fd=parent_fd,
                )
                try:
                    info = os.fstat(fd)
                except BaseException:
                    # no content has been added to the exclusively created entry
                    os.unlink(path.name, dir_fd=parent_fd)
                    os.close(fd)
                    raise
                destination = Destination(
                    parent_fd,
                    path.name,
                    fd,
                    (info.st_dev, info.st_ino),
                    row["source_candidate"],
                )
                owner.callback(retire_destination, destination)
                destinations.append(destination)
                # reject an unexpected filesystem or object identity
                if (
                    info.st_dev != fixture_device
                    or info.st_uid != os.getuid()
                    or info.st_nlink != 1
                    or stat.S_IMODE(info.st_mode) != 0o600
                    or not stat.S_ISREG(info.st_mode)
                ):
                    raise ValueError("new fixture file identity differs")
                length = sizes[destination.source]
                os.ftruncate(fd, length)
                destination.memory = locked_mapping(fd, length)
        # stream each source exactly once into its already locked owned destinations
        for source in sources:
            check_window(start)
            copies = [
                destination
                for destination in destinations
                if destination.source == source.path
            ]
            copy_to_held(source.fd, source.before.st_size, copies, buffer)
        # open only the exact independently owned destination inodes read-only for hashing
        expected_by_path = {source.path: source.digest for source in sources}
        hash_inputs = [
            (source.fd, source.before.st_size, source.digest) for source in sources
        ]
        # keep original mapped descriptors locked while the verifier holds read-only descriptors
        for destination in destinations:
            read_fd = os.open(
                destination.name,
                os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC,
                dir_fd=destination.parent,
            )
            owner.callback(os.close, read_fd)
            # ensure the verifier receives the very same destination inode
            if identity(os.fstat(read_fd)) != identity(os.fstat(destination.fd)):
                raise ValueError("hash descriptor differs")
            hash_inputs.append(
                (
                    read_fd,
                    sizes[destination.source],
                    expected_by_path[destination.source],
                )
            )
        worker_locked = verify_hashes(hash_inputs)
        # account for the separate small locked worker within the fixed overhead reserve
        if type(worker_locked) is not int or not 0 < worker_locked <= OVERHEAD:
            raise ValueError("hash worker lock accounting differs")
        # recheck all held source descriptor identities inside this process
        for source in sources:
            check_window(start)
            # the parent separately owns canonical path and root ownership bookends
            if identity(os.fstat(source.fd)) != identity(source.before):
                raise ValueError("held source changed during staging")
        # recheck actual file metadata and path identity after the body verification
        for destination in destinations:
            info = os.fstat(destination.fd)
            # verify exact held file and matching destination path
            if (
                info.st_size != sizes[destination.source]
                or info.st_nlink != 1
                or identity(info)
                != identity(
                    os.stat(
                        destination.name,
                        dir_fd=destination.parent,
                        follow_symlinks=False,
                    )
                )
            ):
                raise ValueError("fixture destination changed")
        verify_shape(
            candidate["parent_layout"],
            candidate["parent_directories"],
            candidate["parent_negative_selectors"],
            roots["parent"],
        )
        verify_shape(
            candidate["target_layout"],
            candidate["target_directories"],
            [],
            roots["target"],
        )
        check_window(start)
    # no receipt is produced until every cleanup callback has returned
    return {
        "schema": "ferry-p2-a0-ram-only-fixture-provision-test-v1",
        "status": "staged-tree-verified-and-retired",
        "verified_source_count": len(sources),
        "verified_parent_files": len(candidate["parent_layout"]),
        "verified_target_files": len(candidate["target_layout"]),
        "negative_selectors_absent": len(candidate["parent_negative_selectors"]),
        "locked_destination_and_buffer_bytes": locked_bytes,
        "peak_envelope_bytes": PEAK_LIMIT,
        "guest_tmpfs_verified": True,
        "guest_pages_locked_before_copy": True,
        "digest_worker_all_memory_locked": True,
        "digest_worker_locked_bytes": worker_locked,
        "windows_hypervisor_paging_not_attested": True,
        "retained_runtime_bytes": 0,
        "fixture_retired": True,
        "private_namespace_lifetime_verified": False,
        "source_body_authenticity_independently_signed": False,
        "installed_host_attestation": False,
        "target_executed": False,
        "authority": False,
        "a0_ready": False,
        "whole_host_cap_verified": False,
        "whole_host_docker_containerd_cap": 640 * 1024**3,
    }


# disable the former shared-root operational entrypoint
def main() -> None:
    raise RuntimeError("private namespace owner and host-memory admission required")


# keep helper import available for synthetic tests and a reviewed private owner
if __name__ == "__main__":
    main()
