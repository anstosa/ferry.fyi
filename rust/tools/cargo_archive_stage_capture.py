"""Capture and read back bounded archive bytes from an injected response adapter."""

import hashlib
import os
import re
import stat
import subprocess
import tempfile
from collections.abc import Callable, Iterable
from contextlib import AbstractContextManager, contextmanager
from dataclasses import dataclass
from pathlib import Path

from audit_cargo_stage import exact_members, read_archive
from cargo_archive_capture_inputs import ArchiveRequest, LockedScope, bind_lock
from cargo_capture_custody import identity

RAM = Path("/dev/shm")
HEADER_NAME = re.compile(r"[A-Za-z0-9!#$%&'*+.^_`|~-]{1,128}")
TYPES = {"application/gzip", "application/x-gzip", "application/octet-stream"}
CHUNK = 64 * 1024
MAX_HEADERS = 16 * 1024
STAGE_DIRECTORIES = 2


@dataclass(frozen=True, slots=True)
class Response:
    """A final response from the injected adapter, not proof of a real transfer."""

    status: int
    url: str
    redirects: int
    tls_verify: int
    headers: tuple[tuple[str, str], ...]
    chunks: Iterable[bytes]


@dataclass(frozen=True, slots=True)
class Stage:
    """A verified private scratch snapshot valid only within its context."""

    path: Path
    readback_verified: bool
    files: int
    body_bytes: int
    immutable_mount_verified: bool = False


# refuse incomplete transport or file evidence
def require(condition, detail):
    # never yield a partial stage
    if not condition:
        raise ValueError(detail)


# require one unredirected, unencoded complete response before accepting chunks
def validate_response(request, response):
    require(
        type(response) is Response
        and type(response.status) is int
        and response.status == 200
        and type(response.url) is str
        and response.url == request.url
        and type(response.redirects) is int
        and response.redirects == 0
        and type(response.tls_verify) is int
        and response.tls_verify == 0,
        "unexpected final response status, origin, redirection or TLS result",
    )
    require(
        type(response.headers) is tuple and len(response.headers) <= 128,
        "invalid response header count",
    )
    fields = {}
    length = 0
    # reject ambiguous framing and preserve case-insensitive header identity
    for pair in response.headers:
        require(type(pair) is tuple and len(pair) == 2, "invalid header pair")
        name, value = pair
        require(
            type(name) is str
            and HEADER_NAME.fullmatch(name)
            and type(value) is str
            and len(value) <= 4096
            and all(ch == "\t" or 32 <= ord(ch) <= 126 for ch in value),
            "invalid response header",
        )
        length += len(name) + len(value) + 4
        require(length <= MAX_HEADERS, "response headers exceed byte ceiling")
        fields.setdefault(name.lower(), []).append(value.strip(" \t"))
    require(
        not {"location", "content-range", "transfer-encoding", "trailer"}
        & fields.keys()
        and fields.get("content-length") == [str(request.body_bytes)]
        and fields.get("content-encoding", ["identity"]) == ["identity"]
        and len(fields.get("content-type", ())) == 1
        and fields["content-type"][0] in TYPES,
        "ambiguous or unsupported archive response framing",
    )


# check guest scratch without treating it as backing-host storage approval
def require_scratch(requests):
    info = subprocess.run(
        ["/usr/bin/stat", "-f", "-c", "%T", str(RAM)],
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
        cwd="/",
        stdin=subprocess.DEVNULL,
        capture_output=True,
        timeout=2,
        check=False,
    )
    require(
        info.returncode == 0 and info.stdout == b"tmpfs\n" and RAM.resolve() == RAM,
        "capture requires a canonical tmpfs root",
    )
    stats = os.statvfs(RAM)
    unit = stats.f_frsize
    require(unit > 0, "invalid scratch allocation unit")
    modeled = sum((entry.body_bytes + unit - 1) // unit * unit for entry in requests)
    require(
        stats.f_bavail * unit >= modeled + 8 * 1024**2,
        "insufficient disposable scratch",
    )
    # allow one inode for the private parent and one for its stage
    require(
        stats.f_favail >= len(requests) + STAGE_DIRECTORIES,
        "insufficient disposable scratch inodes",
    )


# write one exact file from a bounded stream without following or replacing a path
def store(directory, request, response):
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC
    fd = os.open(request.filename, flags, mode=0o600, dir_fd=directory)
    hasher = hashlib.sha256()
    total = 0
    with os.fdopen(fd, "wb") as output:
        # reject overflow before writing the offending chunk
        for chunk in response.chunks:
            require(
                type(chunk) is bytes and 0 < len(chunk) <= CHUNK,
                "invalid or oversized body chunk",
            )
            total += len(chunk)
            require(
                total <= request.body_bytes, "archive body longer than pinned length"
            )
            require(output.write(chunk) == len(chunk), "short stage write")
            hasher.update(chunk)
        require(total == request.body_bytes, "archive body shorter than pinned length")
        require(hasher.hexdigest() == request.sha256, "archive body checksum differs")
        output.flush()
        os.fchmod(output.fileno(), 0o400)
        return identity(os.fstat(output.fileno()))


# reread every file from the same directory descriptor before revealing the stage
def custody(directory, requests, written):
    before = identity(os.fstat(directory))
    exact_members(directory, written)
    # compare names, byte hashes, modes and file identities as one private snapshot
    for entry in requests:
        payload, current = read_archive(
            directory, entry.filename, entry.body_bytes, entry.sha256
        )
        del payload
        require(current == written[entry.filename], "archive changed after validation")
        info = os.stat(entry.filename, dir_fd=directory, follow_symlinks=False)
        require(
            stat.S_IMODE(info.st_mode) == 0o400, "archive lost private read-only mode"
        )
    # repeat identity reads to cover changes to an earlier checked member
    for name, observed in written.items():
        require(
            identity(os.stat(name, dir_fd=directory, follow_symlinks=False))
            == observed,
            "archive changed during readback",
        )
    require(
        identity(os.fstat(directory)) == before,
        "archive directory changed during readback",
    )


# expose a complete scratch snapshot to the caller and always discard it
@contextmanager
def capture(
    scope: LockedScope,
    receive: Callable[[ArchiveRequest], AbstractContextManager[Response]],
):
    require(type(scope) is LockedScope, "capture requires a bound lock scope")
    # rebind caller-supplied bytes at the capture boundary
    # the constructor regression rejects lock drift before scratch or receive
    requests = bind_lock(scope.review, scope.manifest, scope.lock).review.requests
    expected = sum(entry.body_bytes for entry in requests)
    require_scratch(requests)
    with tempfile.TemporaryDirectory(prefix="ferry-archive-capture.", dir=RAM) as temp:
        parent = Path(temp)
        partial, complete = parent / "partial", parent / "stage"
        partial.mkdir(mode=0o700)
        directory = os.open(
            partial, os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
        )
        try:
            written = {}
            # finish and close one response before asking for another
            for entry in requests:
                snapshot = None
                with receive(entry) as response:
                    validate_response(entry, response)
                    snapshot = store(directory, entry, response)
                require(snapshot is not None, "adapter suppressed a failed capture")
                written[entry.filename] = snapshot
            custody(directory, requests, written)
            os.fchmod(directory, 0o500)
            # publish only inside an operation-owned directory, not in the worktree
            require(not complete.exists(), "unexpected stage publication path")
            partial.rename(complete)
            require(
                identity(complete.lstat()) == identity(os.fstat(directory)),
                "published stage differs from the verified directory",
            )
        finally:
            os.close(directory)
        yield Stage(complete, True, len(requests), expected)
