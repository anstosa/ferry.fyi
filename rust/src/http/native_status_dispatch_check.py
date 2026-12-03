#!/usr/bin/env python3
"""Compile and test the guarded native status dispatcher in isolation."""

from __future__ import annotations

import hashlib
from pathlib import Path
import subprocess
import tempfile


ROOT = Path(__file__).resolve().parents[3]
HTTP = ROOT / "rust/src/http"
RUST_ORACLE = HTTP / "native_ingress_gate_oracle.rs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
TOOL_HASHES = {
    RUST
    / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
}
ISOLATION = [
    "/usr/bin/unshare",
    "--user",
    "--map-current-user",
    "--net",
    "--pid",
    "--fork",
]
ENVIRONMENT = {
    "HOME": "/tmp/native-status-dispatch-home",
    "LC_ALL": "C",
    "PATH": f"{RUST}:/usr/bin:/bin",
    "TMPDIR": "/dev/shm",
}


def run(*command: object, isolated: bool = False, capture: bool = False) -> str:
    """Run one pinned dispatcher check and optionally return standard output."""
    arguments = [str(value) for value in command]
    # surface captured diagnostics without weakening the failing command
    try:
        completed = subprocess.run(
            [*ISOLATION, *arguments] if isolated else arguments,
            check=True,
            cwd=ROOT,
            env=ENVIRONMENT,
            stdout=subprocess.PIPE if capture else None,
            stderr=subprocess.PIPE,
            text=True,
        )
    except subprocess.CalledProcessError as error:
        raise RuntimeError(error.stderr) from error
    return completed.stdout or ""


def main() -> None:
    """Format, lint, compile and run the isolated status dispatch tests."""
    # reject unreviewed compiler-tool replacement before loading source fixtures
    for path, expected in TOOL_HASHES.items():
        with path.open("rb") as tool:
            actual = hashlib.file_digest(tool, "sha256").hexdigest()
        if actual != expected:
            raise RuntimeError(f"unrecognized {path.name}")

    dispatch = HTTP / "native_status_dispatch.rs"
    tests = HTTP / "native_status_dispatch_tests.rs"
    policy = HTTP / "native_policy_status.rs"
    run(
        RUST / "rustfmt",
        "--edition=2024",
        "--config",
        "skip_children=true",
        "--check",
        dispatch,
        tests,
        policy,
    )
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-native-status-dispatch-"
    ) as directory:
        scratch = Path(directory)
        binary = scratch / "native-status-dispatch-tests"
        flags = ["--edition=2024", "--test", "-D", "warnings", RUST_ORACLE]
        run(
            RUST / "clippy-driver",
            *flags,
            "--emit=metadata",
            "-o",
            scratch / "native-status-dispatch.rmeta",
        )
        run(RUST / "rustc", *flags, "-o", binary)
        output = run(
            binary,
            "native_access::status::tests",
            isolated=True,
            capture=True,
        )
    # require every focused dispatch test to execute rather than only compile
    if "5 passed; 0 failed" not in output:
        raise RuntimeError(f"native status dispatch tests incomplete:\n{output}")
    print("native status dispatch: 5 focused tests passed")


# execute only as the narrow command-line checker
if __name__ == "__main__":
    main()
