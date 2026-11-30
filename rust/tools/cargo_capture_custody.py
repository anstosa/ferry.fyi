"""Assemble frozen Cargo tree evidence; execution and publication are external."""

import hashlib
import json
import os
import stat
import tomllib
from collections.abc import Callable
from dataclasses import dataclass
from itertools import combinations
from pathlib import Path

import audit_cargo_targets as audit

MAX_TOOL_BYTES = 128 * 1024 * 1024
MAX_STDERR = 64 * 1024
MAX_VERSION = 4 * 1024
MAX_ANCESTORS = 64


@dataclass(frozen=True)
class CaptureRequest:
    """Exact inputs expected from an independently reviewed, isolated scope."""

    cwd: Path
    cargo: Path
    rustc: Path
    home: Path
    cargo_home: Path
    tmpdir: Path
    manifest_sha256: str
    lock_sha256: str
    cargo_sha256: str
    rustc_sha256: str


@dataclass(frozen=True)
class Command:
    """A command for a trusted launcher to enforce without inherited environment."""

    argv: tuple[str, ...]
    cwd: Path
    env: tuple[tuple[str, str], ...]
    stdout_limit: int
    stderr_limit: int


@dataclass(frozen=True)
class Completed:
    status: int
    stdout: bytes
    stderr: bytes


@dataclass(frozen=True)
class Bundle:
    manifest: bytes
    lock: bytes
    receipt: bytes
    version: Completed
    views: dict[tuple[str, str], Completed]


# reject aliases before accessing exact review inputs
def canonical(path):
    # reject relative paths and symbolic path components in this lane
    if not path.is_absolute() or path.resolve(strict=True) != path:
        raise ValueError("noncanonical capture path")
    return path


# compare metadata that reads themselves do not change
def identity(metadata):
    return tuple(
        getattr(metadata, name)
        for name in (
            "st_dev",
            "st_ino",
            "st_mode",
            "st_size",
            "st_mtime_ns",
            "st_ctime_ns",
        )
    )


# fingerprint plain inputs with bounded reads, without retaining tool binaries
def fingerprint(path, limit, wanted, *, keep=False):
    # no file bytes are needed without a specific reviewed digest
    if not isinstance(wanted, str) or not audit.SHA256.fullmatch(wanted):
        raise ValueError("invalid expected capture fingerprint")
    canonical(path)
    prior = path.lstat()
    # reject nonregular input before opening it
    if not stat.S_ISREG(prior.st_mode) or not 0 < prior.st_size <= limit:
        raise ValueError("capture input must be a bounded plain file")
    flags = os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK | os.O_CLOEXEC
    with os.fdopen(os.open(path, flags), "rb") as stream:
        start = os.fstat(stream.fileno())
        # bind the opened file to the pre-open type and identity
        if identity(start) != identity(prior):
            raise ValueError("capture input identity changed on open")
        hasher = hashlib.sha256()
        count = 0
        retained = bytearray()
        # read an extra byte to catch growth rather than accepting a prefix
        while count <= limit:
            chunk = stream.read(min(128 * 1024, limit + 1 - count))
            # stop only when the file ends or the byte ceiling is exceeded
            if not chunk:
                break
            count += len(chunk)
            hasher.update(chunk)
            # keep only the bounded metadata files returned in the bundle
            if keep:
                retained.extend(chunk)
        # require stable content and path identity for this read
        if (
            count != start.st_size
            or identity(start) != identity(os.fstat(stream.fileno()))
            or identity(start) != identity(path.lstat())
            or hasher.hexdigest() != wanted
        ):
            raise ValueError("capture input fingerprint changed or did not match")
    return bytes(retained)


# require absence without following symlinks or reading candidate credentials
def absent(path, role):
    try:
        path.lstat()
    except FileNotFoundError:
        return
    raise ValueError(f"unexpected {role} in capture scope")


# cover every hierarchical config candidate, including Cargo's legacy filename
def clean_scope(request):
    dirs = (request.cwd, request.home, request.cargo_home, request.tmpdir)
    # do not reuse the caller's worktree as a private Cargo state directory
    if len(set(dirs)) != len(dirs) or not all(
        canonical(path).is_dir() for path in dirs
    ):
        raise ValueError("capture requires separate canonical directories")
    # private state must not contain the workspace or live inside another input role
    if any(
        left in right.parents or right in left.parents
        for left, right in combinations(dirs, 2)
    ):
        raise ValueError("capture requires separate nonoverlapping directories")
    boundaries = {identity(path.stat())[:2] for path in dirs}
    # refuse different names for the same observed directory
    if len(boundaries) != len(dirs):
        raise ValueError("capture requires separate directory identities")
    # bound config discovery independently of the input byte limit
    if len(request.cwd.parents) > MAX_ANCESTORS:
        raise ValueError("too many capture ancestors")
    configs = []
    cargo_homes = (request.cargo_home, request.home / ".cargo")
    # a symlink or non-directory in the discovery path is not known-empty
    for config_dir in (
        *(folder / ".cargo" for folder in (request.cwd, *request.cwd.parents)),
        *cargo_homes,
    ):
        # do not infer absence through a redirected or malformed directory
        if config_dir.is_symlink() or (config_dir.exists() and not config_dir.is_dir()):
            raise ValueError("unsupported Cargo config directory")
        configs.extend(config_dir / name for name in ("config", "config.toml"))
    # prohibit shadowing, inclusion, source substitutions and wrapper config in this lane
    for path in configs:
        absent(path, "Cargo config")
    # observe credential paths in both the configured and conventional locations
    for folder in cargo_homes:
        for name in ("credentials", "credentials.toml"):
            absent(folder / name, "Cargo credentials")
    # do not inherit a parent manifest or workspace
    for folder in request.cwd.parents:
        absent(folder / "Cargo.toml", "ancestor Cargo manifest")
    return tuple(map(str, configs))


# update evidence both before and after the externally supervised invocation
def snapshot(request):
    configs = clean_scope(request)
    manifest = fingerprint(
        request.cwd / "Cargo.toml",
        audit.MAX_METADATA_INPUT,
        request.manifest_sha256,
        keep=True,
    )
    lock = fingerprint(
        request.cwd / "Cargo.lock",
        audit.MAX_METADATA_INPUT,
        request.lock_sha256,
        keep=True,
    )
    fingerprint(request.cargo, MAX_TOOL_BYTES, request.cargo_sha256)
    fingerprint(request.rustc, MAX_TOOL_BYTES, request.rustc_sha256)
    parsed = tomllib.loads(manifest.decode("utf-8"))
    # inspect only the explicit workspace whose lock is bound here
    if "workspace" in parsed.get("package", {}):
        raise ValueError("redirected Cargo workspace")
    root, _ = audit.locked_packages(manifest, lock)
    return manifest, lock, configs, root


# return only an explicit, stable environment with no caller credentials or wrappers
def clean_environment(request):
    return tuple(
        sorted(
            {
                "CARGO_CACHE_RUSTC_INFO": "0",
                "CARGO_HOME": str(request.cargo_home),
                "CARGO_NET_OFFLINE": "true",
                "HOME": str(request.home),
                "LC_ALL": "C",
                "PATH": "/usr/bin:/bin",
                "RUSTC": str(request.rustc),
                "TMPDIR": str(request.tmpdir),
                "TZ": "UTC",
            }.items()
        )
    )


# require a complete successful result without exposing stderr in exceptions
def checked_result(result, stdout_limit):
    # reject failures, signals and inferred statuses
    if (
        not isinstance(result, Completed)
        or type(result.status) is not int
        or result.status != 0
    ):
        raise ValueError("frozen Cargo invocation failed")
    # refuse partial or unbounded output even on a success status
    if (
        not isinstance(result.stdout, bytes)
        or not isinstance(result.stderr, bytes)
        or not 0 < len(result.stdout) <= stdout_limit
        or len(result.stderr) > MAX_STDERR
    ):
        raise ValueError("incomplete or oversized Cargo output")
    return result


# identify the untouched streams in the same receipt as the exact command
def command_record(argv, result, before, after):
    return {
        "argv": list(argv),
        "status": result.status,
        "stdout_sha256": hashlib.sha256(result.stdout).hexdigest(),
        "stderr_sha256": hashlib.sha256(result.stderr).hexdigest(),
        "stdout_bytes": len(result.stdout),
        "stderr_bytes": len(result.stderr),
        "input_sha256_before": before,
        "input_sha256_after": after,
    }


# report the content checked by a completed snapshot
def input_record(request, observed):
    manifest, lock, _, _ = observed
    return {
        "manifest": hashlib.sha256(manifest).hexdigest(),
        "lock": hashlib.sha256(lock).hexdigest(),
        "cargo": request.cargo_sha256,
        "rustc": request.rustc_sha256,
    }


# collect only with the supplied supervisory execution boundary
def collect(request: CaptureRequest, invoke: Callable[[Command], Completed]) -> Bundle:
    """Collect one complete matrix using an externally authorized, bounded launcher.

    Snapshot consistency does not prove the launcher, source cache, mount or network
    scope. This library has no native launch path and does not publish the bundle.
    """
    baseline = snapshot(request)
    manifest, lock, configs, root = baseline
    env = clean_environment(request)

    # recheck the same review inputs on both sides of each command
    def run(argv, limit):
        before = snapshot(request)
        # refuse prelaunch drift even before giving the caller an invocation
        if before != baseline:
            raise ValueError("capture scope drift before invocation")
        result = invoke(
            Command((str(request.cargo), *argv), request.cwd, env, limit, MAX_STDERR)
        )
        after = snapshot(request)
        # withhold publication if the checked inputs changed during the call
        if after != baseline:
            raise ValueError("capture scope drift after invocation")
        checked_result(result, limit)
        return result, command_record(
            argv, result, input_record(request, before), input_record(request, after)
        )

    version, version_record = run(("--version",), MAX_VERSION)
    version_text = version.stdout.decode("ascii")
    # pin the reported release and preserve the exact version stdout
    if (
        version_text.count("\n") != 1
        or not version_text.endswith("\n")
        or not version_text[:-1].isprintable()
        or version_text.split()[:2] != ["cargo", audit.CARGO_RELEASE]
    ):
        raise ValueError("unexpected Cargo version output")
    views = {}
    targets = {}
    # emit the existing checker matrix plus the additional custody fields
    for target in audit.TARGETS:
        targets[target] = {}
        # retain normal and combined streams independently
        for edges in audit.EDGE_SETS:
            argv = audit.tree_args(target, root[0], edges)
            result, record = run(argv, audit.MAX_TREE_INPUT)
            # do not treat a partial line after a successful exit as a tree
            if not result.stdout.endswith(b"\n"):
                raise ValueError("incomplete Cargo tree output")
            views[target, edges] = result
            targets[target][edges] = record
    receipt = (
        json.dumps(
            {
                "schema": 1,
                "admission_authorized": False,
                "cargo_version": version_text[:-1],
                "cwd": str(request.cwd),
                "manifest_sha256": request.manifest_sha256,
                "lock_sha256": request.lock_sha256,
                "cargo_sha256": request.cargo_sha256,
                "targets": targets,
                "custody": {
                    "version": version_record,
                    "cargo_path": str(request.cargo),
                    "rustc_path": str(request.rustc),
                    "rustc_sha256": request.rustc_sha256,
                    "configuration": "absent-at-all-probed-paths",
                    "config_candidates": configs,
                    "environment": dict(env),
                    "snapshots": "matched-before-and-after-every-command",
                    "admission_authorized": False,
                },
            },
            sort_keys=True,
        ).encode("ascii")
        + b"\n"
    )
    # reject unpublishable receipts before handing them back to the caller
    if len(receipt) > audit.MAX_METADATA_INPUT:
        raise ValueError("capture receipt exceeds metadata limit")
    # require a complete, internally consistent matrix; findings are evidence, not admission
    audit.screen(
        manifest,
        lock,
        receipt,
        {key: stream.stdout for key, stream in views.items()},
        cargo_sha256=request.cargo_sha256,
    )
    return Bundle(manifest, lock, receipt, version, views)
