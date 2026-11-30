#!/usr/bin/env python3
"""Differential-check exact generated forecast snapshot identity."""

from __future__ import annotations

import hashlib
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
NODE = Path("/home/ubuntu/n/bin/node")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
BWRAP = Path("/usr/bin/bwrap")
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
TYPESCRIPT = ROOT / "node_modules/typescript/lib/typescript.js"
MODULE = JOBS / "forecast_exact_cache_identity.rs"
TESTS = JOBS / "forecast_exact_cache_identity_tests.rs"
FIXTURE = JOBS / "forecast_exact_cache_identity_node_fixture.cjs"
CHECKER = Path(__file__)
BEGIN = "forecast exact cache identity begin\n"
END = "\nforecast exact cache identity end"
PINS = {
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    TYPESCRIPT: "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    ROOT
    / "server/lib/forecastIsolation.ts": "074684c7919c5a86ad382dac1512b63b5648a778ca4969cc11fb58454d6b8cab",
    MODULE: "0738918273fc79a8508e53740ac6ae40e8b5cfd23df01bb812c8952ddf5d8a48",
    TESTS: "cce761ca09894d37a6a04136dccd34510c561c25a082ac70d6cf870b5391272b",
    FIXTURE: "3889aa1a3acb76e50a4512c337acbd96872b49e1adb6862767502d033f4b1452",
}
ISOLATION = [
    BWRAP,
    "--unshare-net",
    "--unshare-pid",
    "--die-with-parent",
    "--ro-bind",
    "/",
    "/",
    "--dev",
    "/dev",
    "--proc",
    "/proc",
    "--tmpfs",
    "/dev/shm",
    "--tmpfs",
    "/tmp",
    "--chdir",
    ROOT,
    "--",
    "/usr/bin/env",
    "-i",
    "PATH=/usr/bin:/bin",
    "HOME=/nonexistent",
    "LC_ALL=C",
    "NODE_DISABLE_COMPILE_CACHE=1",
    "PYTHONDONTWRITEBYTECODE=1",
    "TMPDIR=/dev/shm",
    "TZ=UTC",
]
ENVIRONMENT = {
    "HOME": "/nonexistent",
    "LC_ALL": "C",
    "NODE_DISABLE_COMPILE_CACHE": "1",
    "PATH": "/usr/bin:/bin",
    "PYTHONDONTWRITEBYTECODE": "1",
    "TMPDIR": "/dev/shm",
    "TZ": "UTC",
}


def digest(path: Path) -> str:
    """Hash one exact input in bounded chunks."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Fail before or after execution when any validation authority changes."""
    # every executable, parsed source and implementation artifact is exact
    for path, expected in PINS.items():
        if digest(path) != expected:
            raise RuntimeError(f"unrecognized exact-cache input: {path}")


def run(*arguments: object) -> str:
    """Run one local command and retain complete failure diagnostics."""
    result = subprocess.run(
        [str(value) for value in arguments],
        cwd=ROOT,
        env=ENVIRONMENT,
        capture_output=True,
        text=True,
        check=False,
    )
    # partial output cannot prove a successful differential
    if result.returncode != 0:
        raise RuntimeError(
            f"command failed ({result.returncode}): {' '.join(map(str, arguments))}\n"
            f"--- stdout ---\n{result.stdout}\n--- stderr ---\n{result.stderr}"
        )
    return result.stdout


def protocol(output: str) -> str:
    """Return the one complete marker-delimited comparison protocol."""
    # missing or repeated markers indicate a skipped or interleaved oracle
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"exact-cache protocol markers invalid:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0]


def verify_shape() -> None:
    """Reject lossy timestamps, broad mutation and noncanonical contracts."""
    source = MODULE.read_text(encoding="utf-8")
    compact = "".join(source.split())
    required = (
        "source_updated_at:Option<Option<f64>>",
        "SameValueZeroNumber::new(slot.time)",
        "left==right",
        "slot.estimate=forecast.estimate.clone();",
        "slot.tide=forecast.tide.clone();",
        "slot.weather=forecast.weather.clone();",
    )
    # every required anchor protects one externally visible identity rule
    for snippet in required:
        if snippet not in compact:
            raise RuntimeError(f"exact-cache identity anchor missing: {snippet}")
    forbidden = (
        "as i64",
        "as u64",
        ".round()",
        "slot.time =",
        "schedule.source_updated_at =",
        "unsafe",
        "std::net",
        "std::process",
    )
    # no coercion, unrelated mutation, escape hatch or runtime effect is allowed
    for snippet in forbidden:
        if snippet in source:
            raise RuntimeError(f"unexpected exact-cache primitive: {snippet}")
    isolation = (ROOT / "server/lib/forecastIsolation.ts").read_text(encoding="utf-8")
    # bind the implementation to the actual worker snapshot and merge functions
    for snippet in (
        "export const createForecastSnapshots",
        "export const applyForecastSnapshots",
        "snapshot.sourceUpdatedAt !== schedule.sourceUpdatedAt",
        "const slotsByTime = new Map",
    ):
        if snippet not in isolation:
            raise RuntimeError(f"TypeScript forecast identity changed: {snippet}")


def write_harness(path: Path) -> None:
    """Compose the module only with the canonical generated contract."""
    path.write_text(
        "#![allow(dead_code)]\n#![forbid(unsafe_code)]\n"
        f'#[path = "{GENERATED}"] mod generated;\n'
        "mod contract { pub use crate::generated::*; }\n"
        f'#[path = "{JOBS / "forecast_live_crossing.rs"}"] mod forecast_live_crossing;\n'
        f'#[path = "{MODULE}"] mod forecast_exact_cache_identity;\n'
        "fn main() {}\n",
        encoding="utf-8",
    )


def check() -> None:
    """Run exact TypeScript/Rust comparison and focused static checks."""
    verify_pins()
    verify_shape()
    run(RUFF, "check", "--no-cache", CHECKER)
    run(RUFF, "format", "--no-cache", "--check", CHECKER)
    run(RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
    run(NODE, "--check", FIXTURE)
    run(NODE, ROOT / "node_modules/prettier/bin/prettier.cjs", "--check", FIXTURE)
    expected = protocol(run(NODE, FIXTURE))
    assert len(expected.splitlines()) == 12
    with tempfile.TemporaryDirectory(
        prefix="exact-cache-identity-", dir="/dev/shm"
    ) as folder:
        scratch = Path(folder)
        harness = scratch / "identity.rs"
        binary = scratch / "identity"
        write_harness(harness)
        # compile both ordinary and test ancestry under warnings-as-errors
        for flags in ((), ("--test",)):
            run(
                RUST / "clippy-driver",
                "--edition=2024",
                *flags,
                "-Dwarnings",
                "--emit=metadata",
                harness,
                "-o",
                binary,
            )
        # reproduce the differential independently in debug and optimized profiles
        for level in ("0", "3"):
            run(
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                harness,
                "-o",
                binary,
            )
            output = run(
                binary,
                "--exact",
                "forecast_exact_cache_identity::tests::exact_cache_identity_oracle",
                "--nocapture",
                "--test-threads=1",
            )
            assert "1 passed; 0 failed" in output
            actual = protocol(output)
            if actual != expected:
                raise RuntimeError(
                    f"opt-level {level} exact-cache mismatch\n"
                    f"--- TypeScript ---\n{expected}\n--- Rust ---\n{actual}"
                )
            focused = run(
                binary,
                "forecast_exact_cache_identity::tests::",
                "--test-threads=1",
            )
            assert "4 passed; 0 failed" in focused
    verify_pins()
    print(
        "forecast exact cache identity: 12 actual TypeScript lines, "
        "4+4 Rust tests, Clippy/rustfmt/Ruff/Node/Prettier passed"
    )


if __name__ == "__main__":
    # enter a read-only root and no-network namespace before loading the checker body
    subprocess.run(
        [
            *ISOLATION,
            "/usr/bin/python3",
            "-I",
            "-c",
            "import runpy,sys; runpy.run_path(sys.argv[1])['check']()",
            CHECKER,
        ],
        check=True,
    )
