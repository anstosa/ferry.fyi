"""Read-only integrity check of the explicitly approved canonical candidates.

Reports only sizes and integrity results. Does not stage or execute anything.
"""

from __future__ import annotations

import hashlib
import json
import os
import stat
from pathlib import PurePosixPath

import a0_clean_fixture_proposal as proposal

MANIFEST_SHA256 = "cc09521e2d0a6611abf3785fedcc19c23d47633bbe13c82a8844296e51edebc1"
MANIFEST = proposal.EVIDENCE / "a0-clean-fixture-proposal-v1.json"
SOURCE_MAX_BYTES = 171488773
CHUNK_BYTES = 1024 * 1024


# compare stable descriptive metadata, excluding atime from ordinary reads
def identity(info: os.stat_result) -> tuple:
    return (
        info.st_dev,
        info.st_ino,
        info.st_mode,
        info.st_uid,
        info.st_gid,
        info.st_nlink,
        info.st_size,
        info.st_mtime_ns,
        info.st_ctime_ns,
    )


# refuse any directory symlink or unsafe writable source ancestry
def open_parent(root: int, path: str) -> tuple[int, str]:
    lexical = PurePosixPath(path)
    # reject any path outside the fixed absolute lexical form
    if (
        lexical.anchor != "/"
        or str(lexical) != path
        or ".." in lexical.parts
        or len(lexical.parts) < 2
    ):
        raise ValueError("invalid source path")
    parent = os.dup(root)
    try:
        # walk each directory through a held no-follow descriptor
        for component in lexical.parts[1:-1]:
            child = os.open(
                component,
                os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC,
                dir_fd=parent,
            )
            os.close(parent)
            parent = child
            info = os.fstat(parent)
            # require an ordinary trusted directory
            if info.st_uid != 0 or info.st_mode & 0o022:
                raise ValueError("untrusted parent directory")
        return parent, lexical.name
    except BaseException:
        os.close(parent)
        raise


# verify one regular file without following links or retaining body bytes
def check_candidate(root: int, row: dict) -> int:
    parent, name = open_parent(root, row["path"])
    try:
        before = os.stat(name, dir_fd=parent, follow_symlinks=False)
        # refuse special files, untrusted ownership, and out-of-range sizes
        if (
            not stat.S_ISREG(before.st_mode)
            or before.st_uid != 0
            or before.st_mode & 0o022
            or not 0 < before.st_size <= row["max_bytes"]
            or (row["exact_bytes"] is not None and before.st_size != row["exact_bytes"])
        ):
            raise ValueError("candidate metadata differs")
        fd = os.open(
            name,
            os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC,
            dir_fd=parent,
        )
        try:
            # compare the opened identity before reading any body bytes
            if identity(os.fstat(fd)) != identity(before):
                raise ValueError("candidate changed before read")
            digest = hashlib.sha256()
            remaining = before.st_size
            # stream exactly the bounded file size without retaining the content
            while remaining:
                block = os.read(fd, min(remaining, CHUNK_BYTES))
                # reject a short read
                if not block:
                    raise ValueError("candidate ended early")
                digest.update(block)
                remaining -= len(block)
            # require exact EOF, pinned content, and stable descriptor metadata
            if (
                os.read(fd, 1)
                or digest.hexdigest() != row["expected_sha256"]
                or identity(os.fstat(fd)) != identity(before)
            ):
                raise ValueError("candidate content or identity differs")
        finally:
            os.close(fd)
        # recheck the literal canonical path without a body read
        closing_parent, closing_name = open_parent(root, row["path"])
        try:
            closing = os.stat(
                closing_name, dir_fd=closing_parent, follow_symlinks=False
            )
            # reject changes to the leaf or parent identity
            if identity(closing) != identity(before) or identity(
                os.fstat(closing_parent)
            ) != identity(os.fstat(parent)):
                raise ValueError("candidate path changed")
        finally:
            os.close(closing_parent)
        return before.st_size
    finally:
        os.close(parent)


# verify the exact manifest and report only bounded integrity metadata
def main() -> None:
    raw = MANIFEST.read_bytes()
    # require the independently reviewed proposal before any candidate access
    if hashlib.sha256(raw).hexdigest() != MANIFEST_SHA256:
        raise ValueError("manifest differs")
    manifest = json.loads(raw)
    rows = manifest["historical_source_candidates"]
    # enforce the approved count and aggregate read ceiling
    if len(rows) != 55 or sum(row["max_bytes"] for row in rows) != SOURCE_MAX_BYTES:
        raise ValueError("candidate scope differs")
    verified = []
    failure = None
    root = os.open("/", os.O_DIRECTORY | os.O_RDONLY | os.O_NOFOLLOW | os.O_CLOEXEC)
    try:
        # stop on the first failure without retrying or accessing alternate paths
        for row in rows:
            try:
                size = check_candidate(root, row)
                verified.append(
                    {
                        "path": row["path"],
                        "bytes": size,
                        "sha256": row["expected_sha256"],
                    }
                )
            except (OSError, ValueError) as error:
                failure = {"path": row["path"], "reason": str(error)}
                break
    finally:
        os.close(root)
    print(
        json.dumps(
            {
                "schema": "ferry-p2-a0-clean-fixture-read-only-source-check-v1",
                "manifest_sha256": MANIFEST_SHA256,
                "status": "matched"
                if len(verified) == 55 and failure is None
                else "held",
                "verified": verified,
                "verified_bytes": sum(row["bytes"] for row in verified),
                "failure": failure,
                "candidate_count": 55,
                "source_bodies_retained": False,
                "fixture_provisioned": False,
                "execution_authorized": False,
                "authority": False,
                "a0_ready": False,
                "whole_host_cap_verified": False,
            },
            sort_keys=True,
            indent=2,
        )
    )


# run the exact read-only operation only when directly invoked
if __name__ == "__main__":
    main()
