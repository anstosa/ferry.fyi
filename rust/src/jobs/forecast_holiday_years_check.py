#!/usr/bin/env python3
"""Verify source-ordered holiday years against actual TypeScript and Luxon."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
JOBS = ROOT / "rust/src/jobs"
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
CANDIDATES = JOBS / "forecast_historical_candidates.rs"
MODULE = JOBS / "forecast_holiday_years.rs"
TESTS = JOBS / "forecast_holiday_years_tests.rs"
FIXTURE = JOBS / "forecast_holiday_years_node_fixture.cjs"
BEGIN = "forecast holiday years oracle begin\n"
END = "\nforecast holiday years oracle end"
PINNED_FILES = {
    RUST / "rustc": "dbe9bd287947d8508b45f39cf826370d3e78151d85df28eefbcad61cb4fb5d23",
    RUST
    / "rustfmt": "6c85a95ad9a7660279a303f391dc1f601656bf7e0b5b67f545c6733a39dfc789",
    RUST
    / "clippy-driver": "ca0e9da00629fda0d1b3d4c2a1be124e6b81a34a1a3fc03478a06899b4806c8d",
    RUFF: "a6da43076c49d3ae4d95f3a79aee31e0e813924c522e01c6cdb28ec17ad8a607",
    NODE: "b2959781cc5a74c357ffa02367efa8a0330cbb1c9cb347732fdfaaaca381cbcd",
    BWRAP: "523da3e7399044be5163aee6f57a77a6bef7454376e28f0a0627920bae1b76b6",
    ROOT
    / "node_modules/typescript/package.json": "9332e97c30d3e53ed54910b89207ed657fb444066484df6e5b6965bf130865e9",
    ROOT
    / "node_modules/typescript/lib/typescript.js": "569177652966bd528c319171c7dd22860dbf72bde116cbc4f644f1d02bb12e39",
    ROOT
    / "node_modules/luxon/package.json": "bf8c55f4072d01467c1c0c49807722f79577680ac1ff7fa7c030a83716d3db4f",
    ROOT
    / "node_modules/luxon/build/node/luxon.js": "89f0e65bc957cb4574f66f8b4b76b855631d810e5249bf7f5fb98e1e30ace7ca",
    ROOT
    / "node_modules/prettier/package.json": "8cb38508278b3e618eb0fc3df5425c48db1f66202b58cfd430f84bb9dc6a9903",
    ROOT
    / "node_modules/prettier/bin/prettier.cjs": "6e922134a3c76fd4de202959bb6aef50bde0c994148075003a15569b7197906e",
    ROOT
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    CANDIDATES: "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    MODULE: "e3e8379f767a26d84024c73c819bf6bc49547e1797c4e8fee5b03d1c0d18e06b",
    TESTS: "aa11295f8e39c76139cc993171a36c221ff4414ee5cee94d24e4fe43df4366db",
    FIXTURE: "4ae7504718e401bd9051ed59ff90a011b8e9ea023bc13d3d9959e21f5a66b42d",
}


def digest(path: Path) -> str:
    """Return one exact SHA-256 input identity."""
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def verify_pins() -> None:
    """Reject any source, fixture, package or tool drift."""
    # every compiled or executed input belongs to the same evidence set
    for path, expected in PINNED_FILES.items():
        # the first changed byte invalidates this isolated proof
        if digest(path) != expected:
            raise RuntimeError(f"unrecognized holiday-year input: {path}")


def run(scratch: Path, *command: object) -> str:
    """Run one command inside a read-only, no-network, tmpfs-backed sandbox."""
    arguments = [str(value) for value in command]
    environment = {
        "HOME": "/nonexistent",
        "LC_ALL": "C",
        "NODE_DISABLE_COMPILE_CACHE": "1",
        "PATH": f"{RUST}:/usr/bin:/bin",
        "PYTHONDONTWRITEBYTECODE": "1",
        "RUST_BACKTRACE": "0",
        "TMPDIR": str(scratch),
        "TZ": "Asia/Kathmandu",
    }
    isolated = [
        str(BWRAP),
        "--unshare-net",
        "--unshare-pid",
        "--unshare-ipc",
        "--unshare-uts",
        "--die-with-parent",
        "--new-session",
        "--cap-drop",
        "ALL",
        "--ro-bind",
        "/",
        "/",
        "--dev",
        "/dev",
        "--proc",
        "/proc",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        "/dev/shm",
        "--bind",
        str(scratch),
        str(scratch),
        "--chdir",
        str(ROOT),
        "--",
        "/usr/bin/env",
        "-i",
        *(f"{key}={value}" for key, value in environment.items()),
        *arguments,
    ]
    completed = subprocess.run(
        isolated,
        check=False,
        cwd=ROOT,
        env={"PATH": "/usr/bin:/bin"},
        capture_output=True,
        text=True,
        timeout=30,
    )
    # preserve complete diagnostics from the first failed isolated command
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def write_harness(path: Path) -> None:
    """Write one focused crate root over actual generated schedule contracts."""
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        f'#[path = r"{GENERATED}"] mod generated;\n'
        "pub mod contract { pub use super::generated::*; }\n"
        "pub mod jobs {\n"
        f'#[path = r"{CANDIDATES}"] pub mod forecast_historical_candidates;\n'
        f'#[path = r"{MODULE}"] pub mod forecast_holiday_years;\n'
        "}\n",
        encoding="utf-8",
    )


def extract_protocol(output: str) -> str:
    """Return the one exact marker-delimited Rust protocol."""
    # missing or repeated markers indicate filtered or broadened execution
    if output.count(BEGIN) != 1 or output.count(END) != 1:
        raise RuntimeError(f"holiday-year oracle markers missing:\n{output}")
    return output.split(BEGIN, 1)[1].split(END, 1)[0].strip()


def passed_tests(output: str) -> int:
    """Return the exact nonzero passing test count."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # empty or missing filtered output proves no behavior
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"holiday-year test summary missing:\n{output}")
    return int(match.group(1))


def verify_source_shape() -> None:
    """Require the pure ordered boundary and explicit invalid-year identity."""
    source = MODULE.read_text(encoding="utf-8")
    forbidden = ("std::net", "std::process", "tokio", "reqwest", "sqlx", "unsafe")
    # this collector cannot own provider, runtime or database effects
    for snippet in forbidden:
        # reject the first widened effect boundary
        if snippet in source:
            raise RuntimeError(f"holiday-year source widened its boundary: {snippet}")
    required = (
        "pub enum ForecastHolidayYear",
        "Calendar(i32)",
        "Invalid",
        "schedule.slots.iter().map(|slot| slot.time)",
        "slot_times.into_iter().enumerate()",
        "crossings.iter().enumerate()",
        "epoch_seconds * 1000.0",
        "ProjectionIdentityMismatch",
        "if !years.contains(&year)",
    )
    # every anchor protects one observable source or authority invariant
    for snippet in required:
        # missing anchors permit order, invalid-value or identity drift
        if snippet not in source:
            raise RuntimeError(f"holiday-year invariant drifted: {snippet}")
    # schedule insertion must remain before historical crossing insertion
    if source.index("slot_times.into_iter().enumerate()") > source.index(
        "crossings.iter().enumerate()"
    ):
        raise RuntimeError("holiday-year source order changed")


def main() -> None:
    """Run AST/Luxon, lint, debug, optimized and differential checks."""
    verify_pins()
    verify_source_shape()
    # all compiler outputs remain in bounded volatile memory
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-holiday-years-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "root.rs"
        binary = scratch / "holiday-years"
        write_harness(harness)
        run(scratch, RUFF, "format", "--check", "--no-cache", __file__)
        run(scratch, RUFF, "check", "--no-cache", __file__)
        run(scratch, RUST / "rustfmt", "--edition=2024", "--check", MODULE, TESTS)
        run(scratch, NODE, "--check", FIXTURE)
        run(
            scratch,
            NODE,
            ROOT / "node_modules/prettier/bin/prettier.cjs",
            "--check",
            FIXTURE,
        )
        expected = run(scratch, NODE, FIXTURE).strip()
        # the actual source fixture must retain UTC, Pacific and empty cases
        if len(expected.splitlines()) != 3:
            raise RuntimeError("holiday-year TypeScript case count changed")
        run(
            scratch,
            RUST / "clippy-driver",
            "--edition=2024",
            "--crate-type=lib",
            "-Dwarnings",
            "--emit=metadata",
            harness,
            "-o",
            scratch / "ordinary.rmeta",
        )
        run(
            scratch,
            RUST / "clippy-driver",
            "--edition=2024",
            "--test",
            "-Dwarnings",
            "--emit=metadata",
            harness,
            "-o",
            scratch / "tests.rmeta",
        )
        # both compiler profiles must match the same actual TypeScript protocol
        for level in ("0", "3"):
            run(
                scratch,
                RUST / "rustc",
                "--edition=2024",
                "--test",
                "-C",
                f"opt-level={level}",
                harness,
                "-o",
                binary,
            )
            output = run(scratch, binary, "--nocapture", "--test-threads=1")
            if passed_tests(output) != 3:
                raise RuntimeError(f"holiday-year test count changed at opt={level}")
            actual = extract_protocol(output)
            if actual != expected:
                raise RuntimeError(
                    f"holiday-year differential mismatch at opt={level}\n"
                    f"--- TypeScript ---\n{expected}\n--- Rust ---\n{actual}"
                )
    verify_pins()
    print(
        "forecast holiday years: 3 exact TypeScript/Luxon cases and 3+3 Rust tests passed"
    )


if __name__ == "__main__":
    main()
