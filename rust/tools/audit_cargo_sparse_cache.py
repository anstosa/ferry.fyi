"""Read back a pinned native crates.io sparse cache without launching Cargo."""

import hashlib
import json
import os
import re
import stat
from collections import defaultdict
from pathlib import Path

import audit_cargo_targets as audit
from cargo_capture_custody import canonical, fingerprint, identity

# disk namespace and framing of the reviewed Cargo 1.97.1 sparse source
NAMESPACE = "index.crates.io-1949cf8c6b5b557f"
HEADER = b"\x03\x02\0\0\0"
MAX_PACKAGES = 1024
# the locked web-sys history alone exceeds 4 mib with cargo cache framing
MAX_FILE_BYTES = 8 * 1024**2
MAX_TOTAL_BYTES = 64 * 1024**2
MAX_CONFIG_BYTES = 4096
MAX_VERSIONS = 24000
MAX_JSON_BYTES = 256 * 1024

require = audit.require


# disallow Python's non-JSON numeric constants in persisted index inputs
def invalid_constant(_token):
    raise ValueError("invalid registry JSON constant")


# decode a strict object without silently shadowing a field
def registry_object(raw):
    try:
        value = json.loads(
            raw.decode("utf-8"),
            object_pairs_hook=audit.unique_object,
            parse_constant=invalid_constant,
        )
    except (ValueError, RecursionError) as error:
        raise ValueError("invalid registry JSON") from error
    require(type(value) is dict, "expected registry JSON object")
    return value


# derive the actual lowercase sparse index storage path for one package
def index_path(name):
    require(
        isinstance(name, str) and re.fullmatch(audit.NAME, name), "invalid index name"
    )
    low = name.lower()
    # short registry names use their length as a fixed prefix
    if len(low) <= 2:
        return (str(len(low)), low)
    # three-byte names have their own first-letter shard
    if len(low) == 3:
        return ("3", low[0], low)
    return (low[:2], low[2:4], low)


# read one complete nonempty cache field within its own byte budget
def cache_field(data, start, width):
    end = data.find(b"\0", start, start + width + 1)
    require(end > start, "missing or oversized sparse cache field")
    return data[start:end], end + 1


# compare complete native cache framing and keep only reviewed locked versions
def cache_rows(data, name, locked):
    require(
        isinstance(data, bytes)
        and len(HEADER) < len(data) <= MAX_FILE_BYTES
        and data.startswith(HEADER),
        "unexpected sparse cache format",
    )
    revision, offset = cache_field(data, len(HEADER), 1024)
    require(
        revision.decode("utf-8").isprintable(),
        "invalid sparse cache revision",
    )
    seen = set()
    selected = {}
    # keep the full cache bytes under their separate pin, including unselected history
    while offset < len(data):
        require(len(seen) < MAX_VERSIONS, "sparse cache has too many versions")
        version_raw, offset = cache_field(data, offset, 128)
        row_raw, offset = cache_field(data, offset, MAX_JSON_BYTES)
        version = version_raw.decode("ascii")
        require(
            re.fullmatch(audit.VERSION, version) and version not in seen,
            "invalid or duplicate sparse cache version",
        )
        row = registry_object(row_raw)
        require(
            row.get("name") == name and row.get("vers") == version,
            "sparse cache package or version mismatch",
        )
        digest = row.get("cksum")
        require(
            isinstance(digest, str) and audit.SHA256.fullmatch(digest),
            "invalid sparse cache archive checksum",
        )
        seen.add(version)
        # only exact locked versions contribute to the review projection
        if version not in locked:
            continue
        version_schema = row.get("v", 1)
        yanked = row.get("yanked")
        rust_version = row.get("rust_version")
        require(
            digest == locked[version], "sparse checksum differs from locked archive"
        )
        require(
            type(version_schema) is int
            and version_schema in (1, 2)
            and type(yanked) is bool
            and (
                rust_version is None
                or (
                    isinstance(rust_version, str)
                    and re.fullmatch(r"[0-9]+(?:\.[0-9]+){0,2}", rust_version)
                    and len(rust_version) <= 32
                )
            ),
            "unsupported locked sparse metadata",
        )
        selected[version] = {
            "version": version,
            "archive_sha256": digest,
            "index_row_sha256": hashlib.sha256(row_raw).hexdigest(),
            "rust_version": rust_version,
            "yanked": yanked,
        }
    require(
        selected.keys() == locked.keys(), "locked version missing from sparse cache"
    )
    return [selected[version] for version in sorted(selected)]


# enumerate exact known branches without following aliases or traversing unmatched paths
def exact_tree(root, layout):
    expected = [(root, layout)]
    snapshots = []
    flags = os.O_RDONLY | os.O_DIRECTORY | os.O_NOFOLLOW | os.O_CLOEXEC
    # each stack item covers at most one admitted path prefix
    while expected:
        directory, children = expected.pop()
        canonical(directory)
        before = directory.lstat()
        require(stat.S_ISDIR(before.st_mode), "non-directory in sparse cache layout")
        remaining = set(children)
        descriptor = os.open(directory, flags)
        try:
            require(
                identity(os.fstat(descriptor)) == identity(before),
                "sparse directory changed on open",
            )
            with os.scandir(descriptor) as entries:
                # refuse extra directories without inspecting their contents
                for entry in entries:
                    require(entry.name in remaining, "unexpected sparse cache member")
                    remaining.remove(entry.name)
                    metadata = entry.stat(follow_symlinks=False)
                    branch = children[entry.name]
                    # require a real directory or a single-linked regular file as indicated
                    if branch is not None:
                        require(
                            stat.S_ISDIR(metadata.st_mode),
                            "invalid sparse cache branch",
                        )
                        expected.append((directory / entry.name, branch))
                    else:
                        require(
                            stat.S_ISREG(metadata.st_mode) and metadata.st_nlink == 1,
                            "invalid sparse cache file",
                        )
                    snapshots.append((directory / entry.name, identity(metadata)))
        finally:
            os.close(descriptor)
        require(not remaining, "required sparse cache member missing")
        require(
            identity(directory.lstat()) == identity(before), "sparse cache tree drift"
        )
        snapshots.append((directory, identity(before)))
    return snapshots


# verify the canonical registry download configuration, not a Cargo source override
def require_crates_io_config(raw):
    config = registry_object(raw)
    require(
        config.keys() <= {"dl", "api", "auth-required"}
        and config.get("dl") == "https://static.crates.io/crates"
        and config.get("api") == "https://crates.io"
        and config.get("auth-required", False) is False,
        "unsupported crates.io download configuration",
    )


# enforce both read ceilings before opening a pinned metadata file
def fingerprint_member(path, file_limit, remaining, digest):
    require(
        path.lstat().st_size <= remaining,
        "sparse cache snapshot byte budget exceeded",
    )
    return fingerprint(path, min(file_limit, remaining), digest, keep=True)


# join a complete pinned sparse cache against the already reviewed lock cohort
def verify_sparse_cache(
    cache_root: Path,
    lock_objects: dict,
    cache_pins: dict,
    *,
    config_sha256: str,
) -> dict:
    require(
        isinstance(cache_root, Path)
        and cache_root.name == NAMESPACE
        and isinstance(lock_objects, dict)
        and isinstance(cache_pins, dict)
        and 0 < len(lock_objects) <= MAX_PACKAGES,
        "invalid sparse cache request",
    )
    locked = defaultdict(dict)
    # group selected lock entries by their exact package identity
    for key, checksum in lock_objects.items():
        require(type(key) is tuple and len(key) == 2, "invalid locked sparse identity")
        name, version = key
        require(
            isinstance(version, str)
            and len(version) <= 128
            and re.fullmatch(audit.VERSION, version)
            and isinstance(checksum, str)
            and audit.SHA256.fullmatch(checksum),
            "invalid locked sparse checksum or version",
        )
        index_path(name)
        locked[name][version] = checksum
    require(
        cache_pins.keys() == locked.keys(), "sparse pins do not match the lock names"
    )
    files = {}
    layout = {".cache": {}, "config.json": None}
    # build only the known registry branches and refuse lowercase name aliases
    for name in sorted(locked):
        parts = index_path(name)
        require(parts not in files, "aliased sparse cache path")
        files[parts] = name
        leaf = layout[".cache"]
        # each directory depth is fixed by the native sharding rule
        for part in parts[:-1]:
            leaf = leaf.setdefault(part, {})
        leaf[parts[-1]] = None
    where = cache_root / "config.json"
    snapshots = exact_tree(cache_root, layout)
    config = fingerprint_member(where, MAX_CONFIG_BYTES, MAX_TOTAL_BYTES, config_sha256)
    require_crates_io_config(config)
    total = len(config)
    rows = []
    # recheck content-derived evidence from each separately pinned native file
    for parts, name in files.items():
        location = cache_root.joinpath(".cache", *parts)
        digest = cache_pins[name]
        data = fingerprint_member(
            location, MAX_FILE_BYTES, MAX_TOTAL_BYTES - total, digest
        )
        total += len(data)
        rows.append(
            {
                "name": name,
                "sha256": digest,
                "bytes": len(data),
                "locked_versions": cache_rows(data, name, locked[name]),
            }
        )
    # withhold the receipt if a checked input or directory changed during readback
    for path, prior in snapshots:
        require(identity(path.lstat()) == prior, "sparse cache changed during readback")
    canonical(cache_root)
    return {
        "schema": "ferry-p3-cargo-sparse-cache-verification-v1",
        "index_checksums_verified": True,
        "production_admission_authorized": False,
        "config_sha256": config_sha256,
        "locked_objects": len(lock_objects),
        "bytes": total,
        "files": rows,
    }
