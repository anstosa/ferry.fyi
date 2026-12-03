#!/usr/bin/env python3
"""Verify source-exact holiday profiles against extracted forecast.ts helpers."""

from __future__ import annotations

import hashlib
import re
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
RUST = Path("/home/linuxbrew/.linuxbrew/Cellar/rust/1.97.1/bin")
RUFF = Path("/home/linuxbrew/.linuxbrew/bin/ruff")
NODE = Path("/home/ubuntu/n/bin/node")
BWRAP = Path("/usr/bin/bwrap")
JOBS = ROOT / "rust/src/jobs"
MODULE = JOBS / "forecast_source_holiday_profile.rs"
TESTS = JOBS / "forecast_source_holiday_profile_tests.rs"
FIXTURE = JOBS / "forecast_source_holiday_profile_node_fixture.cjs"
CANDIDATES = JOBS / "forecast_historical_candidates.rs"
GENERATED = ROOT / "rust/src/contract/generated_schedule.rs"
ORACLE_BEGIN = "forecast source holiday profile oracle begin"
ORACLE_END = "forecast source holiday profile oracle end"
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
    / "server/lib/forecast.ts": "6b2caf436f645e5c52d3058e7a70467a28d5c47e8d8a8da63f35f754eb763e77",
    GENERATED: "7d77a8a546cb777fd8df3b3bd56990fa82e8dc9d42124134a97c2578eb559c09",
    CANDIDATES: "52c17d6129d5a00ffb06cd444777bcc220b0c0f5c923c75eb850d19e66afab76",
    FIXTURE: "84e12e590fc9e288edf4275c422d9cf217f623a326f9477b13fde99b7a0f5200",
}


def digest(path: Path) -> str:
    """Return one exact SHA-256 validation identity."""
    value = hashlib.sha256()
    with path.open("rb") as source:
        # keep validation memory bounded while hashing every byte
        for chunk in iter(lambda: source.read(1024 * 1024), b""):
            value.update(chunk)
    return value.hexdigest()


def run(
    scratch: Path,
    *command: object,
    extra_environment: dict[str, str] | None = None,
) -> str:
    """Run one command read-only, without network, and with tmpfs outputs."""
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
    # checker-controlled oracle flags are the only accepted environment extension
    if extra_environment:
        environment.update(extra_environment)
    arguments = [str(value) for value in command]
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
    # preserve complete diagnostics from the first isolated failure
    if completed.returncode != 0:
        raise RuntimeError(
            f"command failed ({completed.returncode}): {' '.join(arguments)}\n"
            f"--- stdout ---\n{completed.stdout}\n"
            f"--- stderr ---\n{completed.stderr}"
        )
    return completed.stdout


def write_harness(path: Path) -> None:
    """Write one focused crate root through actual accepted calendar types."""
    path.write_text(
        "#![forbid(unsafe_code)]\n"
        "pub mod contract {\n"
        f'    #[path = r"{GENERATED}"] pub mod generated_schedule;\n'
        "    pub use generated_schedule::*;\n"
        "}\n"
        "pub mod jobs {\n"
        f'    #[path = r"{CANDIDATES}"] pub mod forecast_historical_candidates;\n'
        f'    #[path = r"{MODULE}"] pub mod forecast_source_holiday_profile;\n'
        "}\n",
        encoding="utf-8",
    )


def extract_protocol(output: str) -> str:
    """Extract one marker-delimited Rust differential protocol."""
    # duplicated or missing markers indicate a filtered or drifted harness
    if output.count(ORACLE_BEGIN) != 1 or output.count(ORACLE_END) != 1:
        raise RuntimeError(f"Rust holiday-profile oracle markers missing:\n{output}")
    return output.split(ORACLE_BEGIN, 1)[1].split(ORACLE_END, 1)[0].strip()


def passed_tests(output: str) -> int:
    """Return the exact nonzero passing count from one focused Rust run."""
    match = re.search(r"test result: ok\. (\d+) passed; 0 failed", output)
    # missing or empty summaries provide no test evidence
    if match is None or int(match.group(1)) == 0:
        raise RuntimeError(f"holiday-profile test summary missing:\n{output}")
    return int(match.group(1))


def verify_source_shape() -> None:
    """Require the held pure boundary, source order, and borrowed labels."""
    text = MODULE.read_text(encoding="utf-8")
    forbidden = (
        "std::net",
        "std::process",
        "reqwest",
        "tokio",
        "sqlx",
        "diesel",
        "unsafe",
        "String",
        "HashMap",
        "getWashingtonHolidayDates",
    )
    # reject fetching, packages, allocation, or a second holiday representation
    for snippet in forbidden:
        # the first forbidden primitive invalidates this pure source slice
        if snippet in text:
            raise RuntimeError(f"holiday profile widened its boundary: {snippet}")
    required = (
        "&BTreeSet<ForecastLocalDate>",
        "P: ForecastLocalCalendarProjection",
        "Option<&'static str>",
        "Projection(E)",
        "ProjectionIdentityMismatch",
        ".project_local_millis(epoch_millis)",
        "for offset in [0, 1, -1, 2, -2]",
        "for offset in -HOLIDAY_WINDOW_DAYS..=HOLIDAY_WINDOW_DAYS",
        'const HOLIDAY_FALLBACK: &str = "holiday"',
        'return Some("Native American Heritage Day")',
        "ensure_projection_identity(&projection_identity, projection)?",
    )
    # every anchor binds one source-visible or authority-custody invariant
    for snippet in required:
        # missing anchors allow silent semantic weakening
        if snippet not in text:
            raise RuntimeError(f"holiday profile invariant drifted: {snippet}")
    ordered = [
        text.index("let projection_identity = projection.identity()"),
        text.index(".project_local_millis(epoch_millis)"),
        text.index("for offset in [0, 1, -1, 2, -2]"),
        text.index("for offset in -HOLIDAY_WINDOW_DAYS..=HOLIDAY_WINDOW_DAYS"),
        text.rindex("ensure_projection_identity(&projection_identity, projection)?"),
    ]
    # the exact-date and window fields cannot precede nearest-holiday selection
    if ordered != sorted(ordered):
        raise RuntimeError("holiday profile source evaluation order changed")


def main() -> None:
    """Run pinned AST, Clippy, debug, optimized and differential checks."""
    # replaced tools or authorities invalidate this accepted evidence set
    for path, expected in PINNED_FILES.items():
        # stop on the first byte identity outside the reviewed proof
        if digest(path) != expected:
            raise RuntimeError(f"unrecognized pinned artifact: {path}")
    verify_source_shape()
    # keep every generated compiler and checker artifact on memory-backed scratch
    with tempfile.TemporaryDirectory(
        dir="/dev/shm", prefix="ferry-forecast-source-holiday-profile-"
    ) as directory:
        scratch = Path(directory)
        harness = scratch / "root.rs"
        write_harness(harness)
        run(scratch, RUFF, "format", "--check", "--no-cache", __file__)
        run(scratch, RUFF, "check", "--no-cache", __file__)
        run(
            scratch,
            RUST / "rustfmt",
            "--edition=2024",
            "--check",
            MODULE,
            TESTS,
        )
        run(scratch, NODE, "--check", FIXTURE)
        node_protocol = run(scratch, NODE, FIXTURE, "--emit").strip()
        # the actual TypeScript fixture must retain all directed holiday cases
        if len(node_protocol.splitlines()) != 9:
            raise RuntimeError("actual TypeScript holiday-profile case count changed")
        ordinary_flags = [
            "--edition=2024",
            "--crate-type=lib",
            "-D",
            "warnings",
            harness,
        ]
        test_flags = ["--edition=2024", "--test", "-D", "warnings", harness]
        run(
            scratch,
            RUST / "clippy-driver",
            *ordinary_flags,
            "--emit=metadata",
            "-o",
            scratch / "ordinary.rmeta",
        )
        run(
            scratch,
            RUST / "clippy-driver",
            *test_flags,
            "--emit=metadata",
            "-o",
            scratch / "tests.rmeta",
        )
        binaries = []
        # compile the identical focused crate in both required profiles
        for name, optimization in (("debug", []), ("optimized", ["-O"])):
            binary = scratch / f"tests-{name}"
            run(scratch, RUST / "rustc", *test_flags, *optimization, "-o", binary)
            binaries.append(binary)
        rust_protocols = []
        # both compiler profiles must pass and emit identical actual-source bytes
        for binary in binaries:
            output = run(
                scratch,
                binary,
                "jobs::forecast_source_holiday_profile::tests",
                "--test-threads=1",
            )
            # exactly five focused tests reject filtered or accidental suites
            if passed_tests(output) != 5:
                raise RuntimeError("holiday-profile Rust test count changed")
            oracle_output = run(
                scratch,
                binary,
                "jobs::forecast_source_holiday_profile::tests::closed_vectors_match_actual_typescript",
                "--exact",
                "--nocapture",
                extra_environment={"FORECAST_SOURCE_HOLIDAY_PROFILE_EMIT_ORACLE": "1"},
            )
            rust_protocols.append(extract_protocol(oracle_output))
        # any byte mismatch includes offsets, signed zero, labels and boolean fields
        if any(protocol != node_protocol for protocol in rust_protocols):
            raise RuntimeError(
                "forecast source holiday profile diverged from forecast.ts"
            )

    print(
        "forecast source holiday profile: 9 extracted TypeScript differential cases and "
        "5 debug + 5 optimized Rust tests passed"
    )
    # report exact deliverable identities without mutating durable state
    for source in (MODULE, TESTS, FIXTURE, Path(__file__)):
        print(f"{digest(source)}  {source.relative_to(ROOT)}")


# execute only when invoked as the standalone isolated checker
if __name__ == "__main__":
    main()
