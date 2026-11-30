"""Durable marker primitives for a separately approved row-56 v5 candidate."""

import fcntl
import hashlib
import os
import stat
import time
from dataclasses import dataclass

from row56_successor_custody_v5 import (
    GOAL_ID,
    LEDGER_LINE_MAX_BYTES,
    LEDGER_MAX_BYTES,
    LEDGER_MAX_RECORDS,
    MARKER_NAME,
    PRELAUNCH_KEY,
    PRIOR_PACKET_SHA256,
    PRIOR_TERMINAL_KEY,
    TERMINAL_KEY,
    _parse_ledger,
    approval_evidence,
)

LEDGER = "ledger.jsonl"
PRIOR_MARKER = "native-metadata-map-attempt.started"
PRIOR_TERMINAL_EVIDENCE_SHA = (
    "a33978f8067c212e853a7a68fb30ff5a6c5af24eaeb80c811888e5a01ec187fa"
)
SCAN_NS = 5_000_000_000
FD_READ = os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC | os.O_NONBLOCK | os.O_NOATIME
FD_DIR = os.O_RDONLY | os.O_NOFOLLOW | os.O_DIRECTORY | os.O_CLOEXEC


class MarkerHold(Exception):
    """Refuse without leaking actual records or paths."""


@dataclass(frozen=True)
class CustodyResult:
    """A verified local ledger shape is not a user authorization."""

    packet_sha256: str
    ledger_bytes: int
    ledger_records: int
    marker_spent: bool
    marker_identity: tuple | None


def require(ok):
    """Fail closed on every missing or racing field."""
    if not ok:
        raise MarkerHold("row56 one-shot custody hold")


def owned(node):
    """Match the caller's current owner pair without consulting a path."""
    return (node.st_uid, node.st_gid) == (os.getuid(), os.getgid())


def directory_identity(fd):
    """Check one already borrowed directory descriptor, then pin identity."""
    require(type(fd) is int and fd > 2)
    node = os.fstat(fd)
    require(stat.S_ISDIR(node.st_mode) and owned(node) and not node.st_mode & 0o7002)
    require(fcntl.fcntl(fd, fcntl.F_GETFD) & fcntl.FD_CLOEXEC)
    return (node.st_dev, node.st_ino, node.st_mode, node.st_uid, node.st_gid)


def shape(node):
    """Bookend changes but ignore old data-file atime."""
    return (
        node.st_dev,
        node.st_ino,
        node.st_mode,
        node.st_uid,
        node.st_gid,
        node.st_nlink,
        node.st_size,
        node.st_mtime_ns,
        node.st_ctime_ns,
    )


def named(directory, name, maximum, *, private=False):
    """Accept one bounded regular file on the same device and owned scope."""
    node = os.stat(name, dir_fd=directory, follow_symlinks=False)
    require(
        stat.S_ISREG(node.st_mode)
        and node.st_nlink == 1
        and owned(node)
        and not node.st_mode & 0o7113
        and 0 < node.st_size <= maximum
        and node.st_dev == os.fstat(directory).st_dev
        and (not private or stat.S_IMODE(node.st_mode) == 0o600)
    )
    return shape(node)


def read_snapshot(directory, name, maximum, *, private=False):
    """Read a fixed local bookkeeping leaf; never use this on diagnostic targets."""
    expected = named(directory, name, maximum, private=private)
    fd = os.open(name, FD_READ, dir_fd=directory)
    try:
        require(shape(os.fstat(fd)) == expected)
        size = expected[6]
        raw = os.pread(fd, size + 1, 0)
        require(len(raw) == size and shape(os.fstat(fd)) == expected)
        require(named(directory, name, maximum, private=private) == expected)
        return raw, expected
    finally:
        os.close(fd)


def marker_absent(directory):
    """A prior object of any type permanently closes the new attempt path."""
    try:
        os.stat(MARKER_NAME, dir_fd=directory, follow_symlinks=False)
    except FileNotFoundError:
        return
    raise MarkerHold("row56 one-shot custody hold")


def annotation(record, key):
    """Require accepted CLI annotation with all three matching evidence slots."""
    steering = record.get("steering")
    after = steering.get("after") if type(steering) is dict else None
    evidence = record.get("evidence")
    require(
        record.get("event") == "steering_accepted"
        and record.get("goalId") == GOAL_ID
        and type(steering) is dict
        and steering.get("kind") == "annotate_ledger"
        and steering.get("source") == "cli"
        and steering.get("idempotencyKey") == key
        and steering.get("targetGoalIds") == [GOAL_ID]
        and type(evidence) is str
        and type(after) is dict
        and steering.get("evidence") == after.get("evidence") == evidence
    )
    return evidence


def scan_records(raw, packet_sha256, *, expect_grant):
    """Bind the spent old terminal as lineage and the distinct current grant."""
    expected = approval_evidence(packet_sha256)
    old_index = None
    new_index = None
    records = _parse_ledger(raw)
    # validate exact keys regardless of their payload or final ordering
    for index, row in enumerate(records):
        steering = row.get("steering")
        key = steering.get("idempotencyKey") if type(steering) is dict else None
        require(key != TERMINAL_KEY)
        if key == PRIOR_TERMINAL_KEY:
            require(old_index is None)
            evidence = annotation(row, key)
            require(
                hashlib.sha256(evidence.encode()).hexdigest()
                == PRIOR_TERMINAL_EVIDENCE_SHA
            )
            old_index = index
        if key == PRELAUNCH_KEY or row.get("evidence") == expected:
            require(
                expect_grant
                and new_index is None
                and annotation(row, PRELAUNCH_KEY) == expected
            )
            new_index = index
    require(old_index is not None)
    if expect_grant:
        require(new_index is not None and new_index > old_index)
    else:
        require(
            len(raw) <= LEDGER_MAX_BYTES - LEDGER_LINE_MAX_BYTES
            and len(records) < LEDGER_MAX_RECORDS
        )
    return len(records)


def write_new_marker(directory, packet_sha256):
    """Spend one name atomically and never remove even an incomplete marker."""
    payload = (packet_sha256 + "\n").encode("ascii")
    flags = os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW | os.O_CLOEXEC
    fd = os.open(MARKER_NAME, flags, 0o600, dir_fd=directory)
    try:
        initial = os.fstat(fd)
        require(
            stat.S_ISREG(initial.st_mode)
            and owned(initial)
            and stat.S_IMODE(initial.st_mode) == 0o600
            and initial.st_nlink == 1
            and initial.st_size == 0
            and initial.st_dev == os.fstat(directory).st_dev
        )
        require(os.write(fd, payload) == len(payload))
        os.fsync(fd)
        written = os.fstat(fd)
        require(written.st_size == len(payload))
        require(
            shape(written) == named(directory, MARKER_NAME, len(payload), private=True)
        )
    finally:
        os.close(fd)
    os.fsync(directory)
    # retain the actual O_EXCL inode identity, not any later same-byte file
    written_shape = shape(written)
    require(named(directory, MARKER_NAME, len(payload), private=True) == written_shape)
    return written_shape


def _check_lease(ledger_dir, prior_dir, destination_dir, packet_sha256, *, spend):
    """Validate three held directories; spend only at an independently approved call site."""
    require(type(spend) is bool)
    require(
        type(packet_sha256) is str
        and len(packet_sha256) == 64
        and all(char in "0123456789abcdef" for char in packet_sha256)
        and packet_sha256 != PRIOR_PACKET_SHA256
    )
    directories = (ledger_dir, prior_dir, destination_dir)
    identities = tuple(directory_identity(fd) for fd in directories)
    require(len({identity[:2] for identity in identities}) == 3)
    cutoff = time.monotonic_ns() + SCAN_NS
    marker_absent(destination_dir)
    prior, previous_shape = read_snapshot(prior_dir, PRIOR_MARKER, 65, private=True)
    require(prior == (PRIOR_PACKET_SHA256 + "\n").encode("ascii"))
    ledger, original_shape = read_snapshot(ledger_dir, LEDGER, LEDGER_MAX_BYTES)
    count = scan_records(ledger, packet_sha256, expect_grant=spend)

    def bookend():
        """Refuse even after a marker if current custody changed during spending."""
        require(time.monotonic_ns() < cutoff)
        require(tuple(directory_identity(fd) for fd in directories) == identities)
        require(named(ledger_dir, LEDGER, LEDGER_MAX_BYTES) == original_shape)
        require(named(prior_dir, PRIOR_MARKER, 65, private=True) == previous_shape)

    bookend()
    marker_identity = None
    if spend:
        # get an fsync-capable duplicate without unpinning the borrowed directory
        writable = os.open(".", FD_DIR, dir_fd=destination_dir)
        try:
            require(directory_identity(writable) == identities[2])
            marker_identity = write_new_marker(writable, packet_sha256)
        finally:
            os.close(writable)
        bookend()
        require(
            named(destination_dir, MARKER_NAME, 65, private=True) == marker_identity
        )
    else:
        marker_absent(destination_dir)
    return CustodyResult(packet_sha256, len(ledger), count, spend, marker_identity)


def check_lease(ledger_dir, prior_dir, destination_dir, packet_sha256, *, spend):
    """Correlate local custody failures without publishing paths or ledger bytes."""
    try:
        return _check_lease(
            ledger_dir, prior_dir, destination_dir, packet_sha256, spend=spend
        )
    except (OSError, ValueError, TypeError, RecursionError):
        raise MarkerHold("row56 one-shot custody hold") from None
